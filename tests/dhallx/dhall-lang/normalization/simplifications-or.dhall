-- RUN: %dhall --normalize %lang/tests/normalization/success/simplifications/orA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] example0 = \\x : Bool -> True, example1 = \\x : Bool -> True, example2 = \\x : Bool -> x, example3 = \\x : Bool -> x, example4 = \\x : Bool -> x [}]}}
