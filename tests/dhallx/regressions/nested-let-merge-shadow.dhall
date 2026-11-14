-- Regression: nested lets + a merge whose handler lambda shadows the outer
-- let binder name must not mix up binder types
-- RUN: %dhall --check < %s | FileCheck %s
-- CHECK: forall (cfg : { qemu : { vserialflags : Optional Text }, toolchain : { llvm_prefix : Text } }) -> Text
λ(cfg : { toolchain : { llvm_prefix : Text }, qemu : { vserialflags : Optional Text } }) →
  let t = cfg.toolchain in
  let q = cfg.qemu in
  merge { Some = λ(t : Text) → t, None = "" } q.vserialflags
