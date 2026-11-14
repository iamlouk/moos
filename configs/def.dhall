let Schema = ./schema.dhall

in  λ(cfg : Schema) →
      let b = cfg.build

      in  ''
          // generated from a dhall config file by `dhall text` — do not edit
          #define MOOSK_CFG_ARCH "${cfg.arch}"
          #define MOOSK_CFG_DEBUG ${if b.debug then "true" else "false"}
          #define MOOSK_CFG_SCHED_TICK_HZ ${Natural/show cfg.sched.tick_hz}
          #define MOOSK_CFG_KERNEL_SHELL2 ${if    cfg.kernel.shell2
                                            then  "1"
                                            else  "0"}
          #define MOOSK_CFG_DRIVERS_UART_NS16550A ${if    cfg.drivers.uart_ns16550a
                                                    then  "1"
                                                    else  "0"}
          #define MOOSK_CFG_DRIVERS_UART_NS16550A_PIO ${if    cfg.drivers.uart_ns16550a_pio
                                                        then  "1"
                                                        else  "0"}
          #define MOOSK_CFG_DRIVERS_UART_PL011 ${if    cfg.drivers.uart_pl011
                                                 then  "1"
                                                 else  "0"}
          #define MOOSK_CFG_DRIVERS_VIRTIO ${if    cfg.drivers.virtio
                                             then  "1"
                                             else  "0"}
          #define MOOSK_CFG_DRIVERS_VIRTIO_MMIO ${if    cfg.drivers.virtio_mmio
                                                  then  "1"
                                                  else  "0"}
          #define MOOSK_CFG_DRIVERS_VIRTIO_PCI ${if    cfg.drivers.virtio_pci
                                                 then  "1"
                                                 else  "0"}
          #define MOOSK_CFG_DRIVERS_VRNG ${if cfg.drivers.rng then "1" else "0"}
          #define MOOSK_CFG_DRIVERS_VSERIAL ${if    cfg.drivers.vserial
                                              then  "1"
                                              else  "0"}
          #define MOOSK_CFG_DRIVERS_P9 ${if cfg.drivers.p9 then "1" else "0"}
          #define MOOSK_CFG_DRIVERS_BLOCK ${if    cfg.drivers.block
                                            then  "1"
                                            else  "0"}
          #define MOOSK_CFG_DRIVERS_VIRTIO_BLK ${if    cfg.drivers.virtio_blk
                                                 then  "1"
                                                 else  "0"}
          #define MOOSK_CFG_DRIVERS_RUST_FS ${if    cfg.drivers.rust_fs
                                              then  "1"
                                              else  "0"}
          #define MOOSK_CFG_DRIVERS_GPU ${if cfg.drivers.gpu then "1" else "0"}
          #define MOOSK_CFG_DRIVERS_KBD ${if cfg.drivers.kbd then "1" else "0"}
          #define MOOSK_CFG_EXTRA_N ${Natural/show
                                        ( List/length
                                            { key : Text, value : Text }
                                            cfg.extra
                                        )}
          inline constexpr moosk::strref moosk_cfg_extra[][2] = {
          ${List/fold
              { key : Text, value : Text }
              cfg.extra
              Text
              ( λ(e : { key : Text, value : Text }) →
                λ(acc : Text) →
                      "  { moosk::strref(\""
                  ++  e.key
                  ++  "\"), moosk::strref(\""
                  ++  e.value
                  ++  ''
                      "\") },
                      ''
                  ++  acc
              )
              ""}
          };
          ''
