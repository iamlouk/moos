-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordLitPun1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x = 0 [}]}}
