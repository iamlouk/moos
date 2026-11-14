-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/LetWithTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\y : Bool -> y}}
