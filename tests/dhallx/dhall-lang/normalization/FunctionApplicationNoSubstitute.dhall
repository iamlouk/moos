-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/FunctionApplicationNoSubstituteA.dhall | FileCheck %s

-- CHECK: {{\\y : Bool -> y}}
