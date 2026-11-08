-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: 5
merge { A = λ(x : Natural) → x, B = 2 } (< A = 5 >)
