-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordLitPun2A.dhall | FileCheck %s

-- CHECK: {{[{] x = 0, y = 1, z = 2 [}]}}
