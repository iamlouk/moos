-- RUN: %dhall --normalize %lang/tests/normalization/success/regression/ComplexRecordSimplificationA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\foo : [{] x : Bool, y : Bool [}] -> \\bar : [{] x : Bool [}] -> \(foo\.[{] x, y [}] // bar\)\.[{] x [}]}}
