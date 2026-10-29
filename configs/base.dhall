-- base.dhall — shared defaults for all targets. Per-target configs merge
-- over this with `//` (Dhall's record merge = inheritance/specialization).
let Schema = ./schema.dhall

let base : Schema =
      { toolchain =
          { llvm_prefix = "/opt/homebrew/opt/llvm"
          , llvm_build = "../llvm-project/build/rel+deb"
          , linux = "../linux"
          }
      , build = { opt = "O2", debug = False }
      , arch = "unset"
      , archflags = ""
      , ldarchflags = ""
      , qemu =
          { binary = "qemu"
          , mem = "128M"
          , smp = 1
          , flags = ""
          , vserialflags = ""
          }
      , drivers = { virtio = True, uart = True, p9 = True }
      , sched = { tick_hz = 100 }
      , extra = [] : List { key : Text, value : Text }
      }

in  base
