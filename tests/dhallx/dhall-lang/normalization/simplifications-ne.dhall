-- RUN: %dhall --normalize %lang/tests/normalization/success/simplifications/neA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] example0 = \\x : Bool -> x, example1 = \\x : Bool -> x, example2 = \\x : Bool -> False [}]}}
