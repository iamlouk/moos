-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordLitAllSugarsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x = [{] y = 1, z = 2 [}] [}]}}
