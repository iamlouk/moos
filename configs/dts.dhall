-- dts.dhall — renders the boot device tree source (dts text) for a target
-- config. Everything is typed: arch scaffolding is the ArchDts union
-- (rendered via merge), devices come from the typed cfg.dev record.
-- Usage: duild text configs/dts.dhall '(./configs/variants/<id>.dhall).config'
let Schema = ./schema.dhall
let T = ./dts-types.dhall
let Virtio = { base : Natural, size : Natural, irq : List Natural }
let hex = \n : Natural -> "0x${Natural/toHex n}"
let cells_hex =
      λ(cs : List Natural) ->
        "<" ++ Text/concatSep " " (List/map Natural Text hex cs) ++ ">"
let irq =
      λ(cs : List Natural) ->
        "<" ++ Text/concatSep " " (List/map Natural Text Natural/show cs) ++ ">"
let opt_prop =
      λ(label : Text) ->
        λ(o : Optional Text) ->
          merge { Some = \t : Text -> "${label} = \"${t}\";", None = "" } o
let cpu_node =
      λ(with_intc : Bool) ->
        λ(e : { index : Natural, value : T.Cpu }) ->
          let c = e.value
          let intc =
                if with_intc
                then "cpu_intc${Natural/show e.index}: interrupt-controller {\n    #interrupt-cells = <1>;\n    interrupt-controller;\n    compatible = \"riscv,cpu-intc\";\n};\n"
                else ""
          in
             "    cpu@${Natural/show e.index} {\n        device_type = \"cpu\";\n        compatible = \"${c.compatible}\";\n        reg = ${cells_hex c.reg};\n        status = \"okay\";\n    ${opt_prop "riscv,isa" c.isa}\n    ${opt_prop "mmu-type" c.mmu_type}\n    ${intc}};\n"
let cpus_node =
      λ(address_cells : Natural) ->
        λ(timebase : Optional Natural) ->
          λ(with_intc : Bool) ->
            λ(cpus : List T.Cpu) ->
              "    cpus {\n        #address-cells = <${Natural/show address_cells}>;\n        #size-cells = <0>;\n    ${merge { Some = \n : Natural -> "timebase-frequency = <${Natural/show n}>;", None = "" } timebase}\n    ${Text/concat (List/map { index : Natural, value : T.Cpu } Text (cpu_node with_intc) (List/indexed T.Cpu cpus))}\n    };\n"
let riscv_intc_refs =
      λ(pairs : List Natural) ->
        λ(cpus : List T.Cpu) ->
          Text/concat
            (List/map { index : Natural, value : T.Cpu } Text
              (λ(e : { index : Natural, value : T.Cpu }) ->
                Text/concat
                  (List/map Natural Text
                    (λ(p : Natural) ->
                      "&cpu_intc${Natural/show e.index} ${Natural/show p} ")
                    pairs)) (List/indexed T.Cpu cpus))
let render_arch =
      λ(a : T.ArchDts) ->
        merge { X86_64 = \x : { cpu_address_cells : Natural, cpus : List T.Cpu } -> cpus_node x.cpu_address_cells (None Natural) False x.cpus, AArch64 = \x : { cpu_address_cells : Natural, cpus : List T.Cpu, gic : { base : Natural, size : Natural, redist_base : Natural, redist_size : Natural } } -> "    interrupt-parent = <&gic>;\n\n${cpus_node x.cpu_address_cells (None Natural) False x.cpus}\n    gic: interrupt-controller@${Natural/toHex x.gic.base} {\n        compatible = \"arm,gic-v3\";\n        #interrupt-cells = <3>;\n        interrupt-controller;\n        reg = <${hex 0} ${hex x.gic.base} ${hex 0} ${hex x.gic.size}>,\n              <${hex 0} ${hex x.gic.redist_base} ${hex 0} ${hex x.gic.redist_size}>;\n    };\n", Riscv = \x : { cpu_address_cells : Natural, timebase : Natural, cpus : List T.Cpu, clint : { base : Natural, size : Natural }, plic : { base : Natural, size : Natural, ndev : Natural } } -> "    interrupt-parent = <&plic>;\n\n${cpus_node x.cpu_address_cells (Some x.timebase) True x.cpus}\n    clint: clint@${Natural/toHex x.clint.base} {\n        compatible = \"sifive,clint0\", \"riscv,clint0\";\n        reg = <${hex 0} ${hex x.clint.base} ${hex 0} ${hex x.clint.size}>;\n        interrupts-extended = <${riscv_intc_refs [3, 7] x.cpus}>;\n    };\n\n    plic: plic@${Natural/toHex x.plic.base} {\n        compatible = \"riscv,plic0\", \"sifive,plic-1.0.0\";\n        reg = <${hex 0} ${hex x.plic.base} ${hex 0} ${hex x.plic.size}>;\n        riscv,ndev = <${Natural/show x.plic.ndev}>;\n        interrupt-controller;\n        #interrupt-cells = <1>;\n        interrupts-extended = <${riscv_intc_refs [11, 9] x.cpus}>;\n    };\n" } a
in
   λ(cfg : Schema) ->
     let d = cfg.dev
     let u = d.uart
     let virtio_nodes =
           Text/concat
             (List/map Virtio Text
               (λ(v : Virtio) ->
                 "    virtio_mmio@${Natural/toHex v.base} { compatible = \"virtio,mmio\"; reg = <${hex 0} ${hex v.base} ${hex 0} ${hex v.size}>; interrupts = ${irq v.irq}; };\n")
               d.virtio)
     let earlycon = merge { Some = \t : Text -> t, None = "" } d.earlycon
     let earlycon_line = "        moos,earlycon = \"${earlycon}\";\n"
     -- x86 has no DT interrupt controller (APIC is programmed directly), so
     -- its uart node must not carry an `interrupts` property (dtc warns)
     let uart_irq_line =
           merge
             { X86_64 = \_ : T.ArchDtsX86_64 -> ""
             , AArch64 = \_ : T.ArchDtsAArch64 -> "        interrupts = ${irq u.irq};\n"
             , Riscv = \_ : T.ArchDtsRiscv -> "        interrupts = ${irq u.irq};\n"
             }
             d.archdts
     let chosen_props_lines =
           Text/concat
             (List/map { key : Text, value : Text } Text
               (λ(p : { key : Text, value : Text }) ->
                 "        ${p.key} = \"${p.value}\";\n")
               d.chosen_props)
     in
        "// moosk boot dtb (generated from a configs/*.dhall file by `dhall text` — do not edit)\n/dts-v1/;\n\n/ {\n    model = \"${d.model}\";\n    compatible = \"moos,moosk\";\n    #address-cells = <2>;\n    #size-cells = <2>;\n${render_arch d.archdts}\n    chosen {\n        moos,default-mount = \"share\";\n${chosen_props_lines}${earlycon_line}        stdout-path = \"${d.stdout}\";\n    };\n\n    memory@${Natural/toHex d.memory_base} {\n        device_type = \"memory\";\n        reg = <${hex 0} ${hex d.memory_base} ${hex 0} ${hex d.memory_size}>;\n    };\n\n    uart@${Natural/toHex u.base} {\n        compatible = \"${u.compatible}\";\n        clock-frequency = <${Natural/show u.clock}>;\n        reg = <${hex 0} ${hex u.base} ${hex 0} ${hex u.size}>;\n${uart_irq_line}    };\n${virtio_nodes}};\n"
