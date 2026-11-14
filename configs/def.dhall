let Schema = ./schema.dhall

let KeyValue = { key : Text, value : Text }

let Driver = { mapKey : Text, mapValue : Bool }

-- `#define MOOSK_CFG_<NAME> <0|1>` for one boolean switch
let flag =
      λ(name : Text) →
      λ(on : Bool) →
        "#define MOOSK_CFG_${name} ${if on then "1" else "0"}\n"

in  λ(cfg : Schema) →
      let b = cfg.build

      let drivers =
            List/fold
              Driver
              (toMap cfg.drivers)
              Text
              ( λ(d : Driver) →
                λ(acc : Text) →
                  flag "DRIVERS_${Text/asciiUpper d.mapKey}" d.mapValue ++ acc
              )
              ""

      in  ''
          // generated from a dhall config file by `dhall text` — do not edit
          #define MOOSK_CFG_ARCH "${cfg.arch}"
          #define MOOSK_CFG_DEBUG ${if b.debug then "true" else "false"}
          #define MOOSK_CFG_SCHED_TICK_HZ ${Natural/show cfg.sched.tick_hz}
          ${flag "KERNEL_SHELL2" cfg.kernel.shell2}${drivers}#define MOOSK_CFG_EXTRA_N ${Natural/show
                                                                                      ( List/length
                                                                                          KeyValue
                                                                                          cfg.extra
                                                                                      )}
          inline constexpr moosk::strref moosk_cfg_extra[][2] = {
          ${List/fold
              KeyValue
              cfg.extra
              Text
              ( λ(e : KeyValue) →
                λ(acc : Text) →
                      "  { moosk::strref(\""
                  ++  e.key
                  ++  "\"), moosk::strref(\""
                  ++  e.value
                  ++  ''
                      \") },
                      ''
                  ++  acc
              )
              ""}
          };
          ''
