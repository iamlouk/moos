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
      #define MOOSK_CFG_DRIVERS_VIRTIO ${if cfg.drivers.virtio then "1" else "0"}
      #define MOOSK_CFG_DRIVERS_P9 ${if cfg.drivers.p9 then "1" else "0"}
      #define MOOSK_CFG_DRIVERS_UART ${if cfg.drivers.uart then "1" else "0"}
      #define MOOSK_CFG_EXTRA_N ${Natural/show (List/length { key : Text, value : Text } cfg.extra)}
      inline constexpr const char *const moosk_cfg_extra[][2] = {
      ${List/fold { key : Text, value : Text } cfg.extra Text (λ(e : { key : Text, value : Text }) -> λ(acc : Text) -> acc ++ "  { \"" ++ e.key ++ "\", \"" ++ e.value ++ "\" },\n") ""}
      };
      ''
