-- run.dhall — the interactive QEMU invocation for a variant, as make syntax
-- (the root Makefile includes it as build/<id>/run.mk). The build itself is
-- duild's; this only covers `make run` / `make snake*` / `make gdb`.
let Schema = ./schema.dhall

in  λ(cfg : Schema) →
      let q = cfg.qemu

      let vser = merge { Some = λ(t : Text) → t, None = "" } q.vserialflags

      in  ''
          # generated from configs/variants/<id>.dhall by `duild text` — do not edit
          QEMU         ?= ${q.binary}
          QEMUFLAGS    := ${q.flags}
          VSERIALFLAGS := ${vser}
          ''
