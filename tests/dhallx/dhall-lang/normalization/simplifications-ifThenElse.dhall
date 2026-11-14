-- RUN: %dhall --normalize %lang/tests/normalization/success/simplifications/ifThenElseA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] example0 = \\x : Bool -> x, example1 = \\x : Bool -> \\y : Text -> y [}]}}
