-- Regression: application arguments are select-level, so `f x.y` is
-- `f (x.y)`, not `(f x).y`
-- RUN: %dhall --parse < %s | FileCheck %s
-- CHECK: f x.y
f x.y
