let Schema = ./schema.dhall
in
  λ(cfg : Schema) ->
    let b = cfg.build
    in
      ''
      // generated from a dhall config file by `dhall text` — do not edit
      #define MOOSK_CFG_ARCH "${cfg.arch}"
      #define MOOSK_CFG_DEBUG ${if b.debug then "true" else "false"}
      #define MOOSK_CFG_SCHED_TICK_HZ ${cfg.sched.tick_hz}
      ''
