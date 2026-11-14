-- Regression: `Some x.y` is `Some (x.y)`, not `(Some x).y`
-- RUN: %dhall --check < %s | FileCheck %s
-- CHECK: forall (x : { timebase : Natural }) -> Optional Natural
λ(x : { timebase : Natural }) → Some x.timebase
