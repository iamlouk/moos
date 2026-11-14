-- RUN: %dhall --check < %s | FileCheck %s
-- CHECK: forall (u : { clock : Natural }) -> Text
λ(u : { clock : Natural }) → Natural/show u.clock
