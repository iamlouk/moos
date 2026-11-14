-- RUN: %dhall --normalize %lang/tests/normalization/success/regression/UnsaturatedBuiltinsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] example0 = Natural/fold 0, example1 = List/fold Bool \[True\] [}]}}
