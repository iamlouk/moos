-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordLitAllSugarsA.dhall | FileCheck %s

-- CHECK: {{[{] x = [{] y = 1, z = 2 [}] [}]}}
