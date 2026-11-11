-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/LetA.dhall | FileCheck %s

-- CHECK: {{\\y : Bool -> y}}
