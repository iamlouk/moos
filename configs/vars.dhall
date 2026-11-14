-- vars.dhall — the make variables a variant needs outside the build graph,
-- as make syntax (the root Makefile includes it as build/<id>/vars.mk). The
-- build itself is duild's; this covers the interactive QEMU targets and the
-- host tools the Makefile drives directly (clang-format, the tests/moosk
-- host C++ driver).
let Schema = ./schema.dhall

in  λ(cfg : Schema) →
      let t = cfg.toolchain

      let q = cfg.qemu

      let vser = merge { Some = λ(x : Text) → x, None = "" } q.vserialflags

      in  ''
          # generated from configs/variants/<id>.dhall by `duild text` — do not edit
          QEMU         ?= ${q.binary}
          QEMUFLAGS    := ${q.flags}
          VSERIALFLAGS := ${vser}
          CLANG_FORMAT ?= ${t.clang_format}
          HOST_CXX     ?= ${t.host_cxx}
          ''
