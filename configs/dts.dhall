-- dts.dhall — renders the boot device tree source (dts text) for a target
-- config. Arch scaffolding (cpus, interrupt controller) is selected on
-- cfg.arch; devices come from the typed cfg.dev record.
-- Usage: printf './configs/dts.dhall ./configs/<target>.dhall\n' | dhall text
let Schema = ./schema.dhall

let Virtio = { base : Text, size : Text, irq : Text }

in
  λ(cfg : Schema) ->
    let d = cfg.dev
    let u = d.uart
    let virtio_nodes =
          List/fold Virtio d.virtio Text
            ( λ(v : Virtio) ->
              λ(acc : Text) ->
                "    virtio_mmio@${v.base} { compatible = \"virtio,mmio\"; reg = <0x0 0x${v.base} 0x0 0x${v.size}>; interrupts = <${v.irq}>; };\n"
                ++  acc
            )
            ""
    -- moos,earlycon is only meaningful on rv64 ("sbi"); an empty value on
    -- other arches simply never matches
    let earlycon_line = "        moos,earlycon = \"${d.earlycon}\";\n"
    in
      ''
      // moosk boot dtb (generated from a configs/*.dhall file by `dhall text` — do not edit)
      /dts-v1/;

      / {
          model = "${d.model}";
          compatible = "moos,moosk";
          #address-cells = <2>;
          #size-cells = <2>;
      ${d.archdts}
          chosen {
              moos,default-mount = "share";
      ${earlycon_line}        stdout-path = "${d.stdout}";
          };

          memory@${d.memory_base} {
              device_type = "memory";
              reg = <0x0 0x${d.memory_base} 0x0 0x${d.memory_size}>;
          };

          uart@${u.base} {
              compatible = "${u.compatible}";
              clock-frequency = <${Natural/show u.clock}>;
              reg = <0x0 0x${u.base} 0x0 0x${u.size}>;
              interrupts = <${u.irq}>;
          };
      ${virtio_nodes}};
      ''
