let Schema = ./schema.dhall
let KeyValue = { key : Text, value : Text }
let Driver = { mapKey : Text, mapValue : Bool }
let Limit = { mapKey : Text, mapValue : Natural }
let flag =
      -- `#define MOOSK_CFG_<NAME> <0|1>` for one boolean switch
      λ(name : Text) ->
        \on : Bool -> "#define MOOSK_CFG_${name} ${if on then "1" else "0"}\n"
let numDef =
      -- `#define MOOSK_CFG_<GROUP>_<NAME> <n>` for one `limits` knob
      λ(group : Text) ->
        λ(name : Text) ->
          λ(v : Natural) ->
            "#define MOOSK_CFG_${Text/asciiUpper group}_${Text/asciiUpper name} ${Natural/show v}\n"
let row =
      -- one moosk_cfg_static[] row: { group, name, value-as-text }
      λ(group : Text) ->
        λ(name : Text) ->
          λ(v : Natural) ->
            "  { moosk::strref(\"${group}\"), moosk::strref(\"${name}\"), moosk::strref(\"${Natural/show v}\") },\n"
let foldGroup =
      -- one limits group (a toMap'ed record) -> its macro block + table rows
      λ(group : Text) ->
        λ(m : List Limit) ->
          List/fold Limit m { macros : Text, rows : Text }
            (λ(e : Limit) ->
              λ(acc : { macros : Text, rows : Text }) ->
                { macros = acc.macros ++ numDef group e.mapKey e.mapValue
                , rows = acc.rows ++ row group e.mapKey e.mapValue
                }) { macros = "", rows = "" }
let merge2 =
      λ(a : { macros : Text, rows : Text }) ->
        λ(b : { macros : Text, rows : Text }) ->
          { macros = a.macros ++ b.macros, rows = a.rows ++ b.rows }
in
   λ(cfg : Schema) ->
     let b = cfg.build
     let drivers =
           List/fold Driver (toMap cfg.drivers) Text
             (λ(d : Driver) ->
               λ(acc : Text) ->
                 flag "DRIVERS_${Text/asciiUpper d.mapKey}" d.mapValue ++ acc) ""
     let l = cfg.limits
     -- runtime knobs: defaults only; their `config` table row is hand-written
     -- in kernel/config.cc, so they get no moosk_cfg_static[] entry
     let tunables =
           merge2 (foldGroup "sched" (toMap cfg.sched))
             (foldGroup "net" (toMap cfg.net))
     let limits =
           List/fold { macros : Text, rows : Text }
             [ foldGroup "fs" (toMap l.fs)
             , foldGroup "sched" (toMap l.sched)
             , foldGroup "elf" (toMap l.elf)
             , foldGroup "syscall" (toMap l.syscall)
             , foldGroup "mm" (toMap l.mm)
             , foldGroup "dtb" (toMap l.dtb)
             , foldGroup "printk" (toMap l.printk)
             , foldGroup "wasm" (toMap l.wasm)
             , foldGroup "shell" (toMap l.shell)
             , foldGroup "net" (toMap l.net)
             , foldGroup "con" (toMap l.con)
             , foldGroup "rng" (toMap l.rng)
             , foldGroup "virtio" (toMap l.virtio)
             ] { macros : Text, rows : Text } merge2 { macros = "", rows = "" }
     in
        "// generated from a dhall config file by `dhall text` — do not edit\n#define MOOSK_CFG_ARCH \"${cfg.arch}\"\n#define MOOSK_CFG_DEBUG ${if b.debug then "true" else "false"}\n${tunables.macros}${flag "KERNEL_SHELL2" cfg.kernel.shell2}${drivers}${limits.macros}#define MOOSK_CFG_EXTRA_N ${Natural/show (List/length KeyValue cfg.extra)}\ninline constexpr moosk::strref moosk_cfg_extra[][2] = {\n${List/fold KeyValue cfg.extra Text (\e : KeyValue -> \acc : Text -> "  { moosk::strref(\"" ++ e.key ++ "\"), moosk::strref(\"" ++ e.value ++ "\\\") },\n" ++ acc) ""}\n};\nstruct moosk_cfg_static_ent { moosk::strref sec; moosk::strref name; moosk::strref value; };\ninline constexpr moosk_cfg_static_ent moosk_cfg_static[] = {\n${limits.rows}};\n"
