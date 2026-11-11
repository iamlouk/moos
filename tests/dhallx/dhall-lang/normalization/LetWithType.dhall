-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/LetWithTypeA.dhall | FileCheck %s

-- CHECK: {{\\y : Bool -> y}}
