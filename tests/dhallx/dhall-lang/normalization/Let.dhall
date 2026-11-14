-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/LetA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\y : Bool -> y}}
