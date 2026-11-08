-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/FunctionApplicationSubstituteA.dhall | FileCheck %s

-- CHECK: {{True}}
