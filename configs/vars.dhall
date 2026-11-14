-- vars.dhall — the make variables a variant needs outside the build graph,
-- as make syntax (the root Makefile includes it as build/<id>/vars.mk). The
-- build itself is duild's; this covers the host tools the Makefile drives
-- directly (clang-format, the tests/moosk host C++ driver).
--
-- The QEMU invocation is *not* here any more: `duild build <variant> run`
-- and friends are interactive ninja targets (configs/moosk/run.dhall).
let Schema = ./schema.dhall

in  λ(cfg : Schema) →
      let t = cfg.toolchain

      in  ''
          # generated from configs/variants/<id>.dhall by `duild text` — do not edit
          CLANG_FORMAT ?= ${t.clang_format}
          HOST_CXX     ?= ${t.host_cxx}
          ''
