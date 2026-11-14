-- dts.dhall — renders the boot device tree source (dts text) for a target
-- config. Everything is typed: arch scaffolding is the ArchDts union
-- (rendered via merge), devices come from the typed cfg.dev record.
-- Usage: duild text configs/dts.dhall '(./configs/variants/<id>.dhall).config'
let Schema = ./schema.dhall

let T = ./dts-types.dhall

let mapList = ../dhallx/dhall-lang/Prelude/List/map.dhall

let indexedList = ../dhallx/dhall-lang/Prelude/List/indexed.dhall

let concatText = ../dhallx/dhall-lang/Prelude/Text/concat.dhall

let concatSepText = ../dhallx/dhall-lang/Prelude/Text/concatSep.dhall

let Virtio = { base : Natural, size : Natural, irq : List Natural }

let hex = λ(n : Natural) → "0x${Natural/toHex n}"

let cells_hex =
      λ(cs : List Natural) →
        "<" ++ concatSepText " " (mapList Natural Text hex cs) ++ ">"

let irq =
      λ(cs : List Natural) →
        "<" ++ concatSepText " " (mapList Natural Text Natural/show cs) ++ ">"

let opt_prop =
      λ(label : Text) →
      λ(o : Optional Text) →
        merge { Some = λ(t : Text) → "${label} = \"${t}\";", None = "" } o

let cpu_node =
      λ(with_intc : Bool) →
      λ(e : { index : Natural, value : T.Cpu }) →
        let c = e.value

        let intc =
              if    with_intc
              then  ''
                    cpu_intc${Natural/show e.index}: interrupt-controller {
                        #interrupt-cells = <1>;
                        interrupt-controller;
                        compatible = "riscv,cpu-intc";
                    };
                    ''
              else  ""

        in  ''
                cpu@${Natural/show e.index} {
                    device_type = "cpu";
                    compatible = "${c.compatible}";
                    reg = ${cells_hex c.reg};
                    status = "okay";
                ${opt_prop "riscv,isa" c.isa}
                ${opt_prop "mmu-type" c.mmu_type}
                ${intc}};
            ''

let cpus_node =
      λ(address_cells : Natural) →
      λ(timebase : Optional Natural) →
      λ(with_intc : Bool) →
      λ(cpus : List T.Cpu) →
        ''
            cpus {
                #address-cells = <${Natural/show address_cells}>;
                #size-cells = <0>;
            ${merge
                { Some =
                    λ(n : Natural) → "timebase-frequency = <${Natural/show n}>;"
                , None = ""
                }
                timebase}
            ${concatText
                ( mapList
                    { index : Natural, value : T.Cpu }
                    Text
                    (cpu_node with_intc)
                    (indexedList T.Cpu cpus)
                )}
            };
        ''

let riscv_intc_refs =
      λ(pairs : List Natural) →
      λ(cpus : List T.Cpu) →
        concatText
          ( mapList
              { index : Natural, value : T.Cpu }
              Text
              ( λ(e : { index : Natural, value : T.Cpu }) →
                  concatText
                    ( mapList
                        Natural
                        Text
                        ( λ(p : Natural) →
                            "&cpu_intc${Natural/show e.index} ${Natural/show
                                                                  p} "
                        )
                        pairs
                    )
              )
              (indexedList T.Cpu cpus)
          )

let render_arch =
      λ(a : T.ArchDts) →
        merge
          { X86_64 =
              λ(x : { cpu_address_cells : Natural, cpus : List T.Cpu }) →
                cpus_node x.cpu_address_cells (None Natural) False x.cpus
          , AArch64 =
              λ ( x
                : { cpu_address_cells : Natural
                  , cpus : List T.Cpu
                  , gic :
                      { base : Natural
                      , size : Natural
                      , redist_base : Natural
                      , redist_size : Natural
                      }
                  }
                ) →
                ''
                ${cpus_node x.cpu_address_cells (None Natural) False x.cpus}
                    gic: interrupt-controller@${Natural/toHex x.gic.base} {
                        compatible = "arm,gic-v3";
                        #interrupt-cells = <3>;
                        interrupt-controller;
                        reg = <${hex 0} ${hex
                                            x.gic.base} ${hex
                                                            0} ${hex
                                                                   x.gic.size}>,
                              <${hex
                                   0} ${hex
                                          x.gic.redist_base} ${hex
                                                                 0} ${hex
                                                                        x.gic.redist_size}>;
                    };
                ''
          , Riscv =
              λ ( x
                : { cpu_address_cells : Natural
                  , timebase : Natural
                  , cpus : List T.Cpu
                  , clint : { base : Natural, size : Natural }
                  , plic : { base : Natural, size : Natural, ndev : Natural }
                  }
                ) →
                ''
                    interrupt-parent = <&plic>;

                ${cpus_node x.cpu_address_cells (Some x.timebase) True x.cpus}
                    clint: clint@${Natural/toHex x.clint.base} {
                        compatible = "sifive,clint0", "riscv,clint0";
                        reg = <${hex
                                   0} ${hex
                                          x.clint.base} ${hex
                                                            0} ${hex
                                                                   x.clint.size}>;
                        interrupts-extended = <${riscv_intc_refs
                                                   [ 3, 7 ]
                                                   x.cpus}>;
                    };

                    plic: plic@${Natural/toHex x.plic.base} {
                        compatible = "riscv,plic0", "sifive,plic-1.0.0";
                        reg = <${hex
                                   0} ${hex
                                          x.plic.base} ${hex
                                                           0} ${hex
                                                                  x.plic.size}>;
                        riscv,ndev = <${Natural/show x.plic.ndev}>;
                        interrupt-controller;
                        #interrupt-cells = <1>;
                        interrupts-extended = <${riscv_intc_refs
                                                   [ 11, 9 ]
                                                   x.cpus}>;
                    };
                ''
          }
          a

in  λ(cfg : Schema) →
      let d = cfg.dev

      let u = d.uart

      let virtio_nodes =
            concatText
              ( mapList
                  Virtio
                  Text
                  ( λ(v : Virtio) →
                      ''
                          virtio_mmio@${Natural/toHex
                                          v.base} { compatible = "virtio,mmio"; reg = <${hex
                                                                                           0} ${hex
                                                                                                  v.base} ${hex
                                                                                                              0} ${hex
                                                                                                                     v.size}>; interrupts = ${irq
                                                                                                                                                v.irq}; };
                      ''
                  )
                  d.virtio
              )

      let earlycon = merge { Some = λ(t : Text) → t, None = "" } d.earlycon

      let earlycon_line =
            ''
                    moos,earlycon = "${earlycon}";
            ''

      in  ''
          // moosk boot dtb (generated from a configs/*.dhall file by `dhall text` — do not edit)
          /dts-v1/;

          / {
              model = "${d.model}";
              compatible = "moos,moosk";
              #address-cells = <2>;
              #size-cells = <2>;
          ${render_arch d.archdts}
              chosen {
                  moos,default-mount = "share";
          ${earlycon_line}        stdout-path = "${d.stdout}";
              };

              memory@${Natural/toHex d.memory_base} {
                  device_type = "memory";
                  reg = <${hex 0} ${hex
                                      d.memory_base} ${hex
                                                         0} ${hex
                                                                d.memory_size}>;
              };

              uart@${Natural/toHex u.base} {
                  compatible = "${u.compatible}";
                  clock-frequency = <${Natural/show u.clock}>;
                  reg = <${hex 0} ${hex u.base} ${hex 0} ${hex u.size}>;
                  interrupts = ${irq u.irq};
              };
          ${virtio_nodes}};
          ''
