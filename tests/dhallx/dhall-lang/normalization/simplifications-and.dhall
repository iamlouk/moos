-- RUN: %dhall --normalize %lang/tests/normalization/success/simplifications/andA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] example0 = \\x : Bool -> x, example1 = \\x : Bool -> x, example2 = \\x : Bool -> False, example3 = \\x : Bool -> False, example4 = \\x : Bool -> x [}]}}
