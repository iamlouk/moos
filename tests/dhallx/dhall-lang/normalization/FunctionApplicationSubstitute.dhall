-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/FunctionApplicationSubstituteA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{True}}
