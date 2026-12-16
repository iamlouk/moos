-- dts-types.dhall — typed device tree scaffolding, shared by schema.dhall
-- (the `dev.archdts` field type) and dts.dhall (the renderer).
-- one cpu node; `isa`/`mmu_type` are riscv-only (Optional), reg is the cell list
let Cpu =
      { reg : List Natural
      , compatible : Text
      , isa : Optional Text
      , mmu_type : Optional Text
      }
let ArchDtsX86_64 =
      { cpu_address_cells : Natural, cpus : List Cpu }
let ArchDtsAArch64 =
      { cpu_address_cells : Natural
      , cpus : List Cpu
      , gic :
        { base : Natural
        , size : Natural
        , redist_base : Natural
        , redist_size : Natural
        }
      }
let ArchDtsRiscv =
      { cpu_address_cells : Natural
      , timebase : Natural
      , cpus : List Cpu
      , clint : { base : Natural, size : Natural }
      , plic : { base : Natural, size : Natural, ndev : Natural }
      }
let ArchDts =
      < X86_64 : ArchDtsX86_64
      | AArch64 : ArchDtsAArch64
      | Riscv : ArchDtsRiscv
      >
in { Cpu = Cpu
   , ArchDts = ArchDts
   , ArchDtsX86_64 = ArchDtsX86_64
   , ArchDtsAArch64 = ArchDtsAArch64
   , ArchDtsRiscv = ArchDtsRiscv
   }
