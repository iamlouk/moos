-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordLitPun2A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x = 0, y = 1, z = 2 [}]}}
