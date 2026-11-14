-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/FunctionApplicationNoSubstituteA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\y : Bool -> y}}
