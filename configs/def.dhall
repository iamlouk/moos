let Schema = ./schema.dhall
let KeyValue = { key : Text, value : Text }
let Driver = { mapKey : Text, mapValue : Bool }
let flag =
      -- `#define MOOSK_CFG_<NAME> <0|1>` for one boolean switch
      λ(name : Text) ->
        \on : Bool -> "#define MOOSK_CFG_${name} ${if on then "1" else "0"}\n"
in
   λ(cfg : Schema) ->
     let b = cfg.build
     let drivers =
           List/fold Driver (toMap cfg.drivers) Text
             (λ(d : Driver) ->
               λ(acc : Text) ->
                 flag "DRIVERS_${Text/asciiUpper d.mapKey}" d.mapValue ++ acc) ""
     in
        "// generated from a dhall config file by `dhall text` — do not edit\n#define MOOSK_CFG_ARCH \"${cfg.arch}\"\n#define MOOSK_CFG_DEBUG ${if b.debug then "true" else "false"}\n#define MOOSK_CFG_SCHED_TICK_HZ ${Natural/show cfg.sched.tick_hz}\n${flag "KERNEL_SHELL2" cfg.kernel.shell2}${drivers}#define MOOSK_CFG_EXTRA_N ${Natural/show (List/length KeyValue cfg.extra)}\ninline constexpr moosk::strref moosk_cfg_extra[][2] = {\n${List/fold KeyValue cfg.extra Text (\e : KeyValue -> \acc : Text -> "  { moosk::strref(\"" ++ e.key ++ "\"), moosk::strref(\"" ++ e.value ++ "\\\") },\n" ++ acc) ""}\n};\n"
