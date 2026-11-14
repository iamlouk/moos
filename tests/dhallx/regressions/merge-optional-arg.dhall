-- RUN: %dhall --check < %s | FileCheck %s
-- CHECK: forall (cfg : { a : Optional Text }) -> Text
λ(cfg : { a : Optional Text }) → merge { Some = λ(t : Text) → t, None = "" } cfg.a
