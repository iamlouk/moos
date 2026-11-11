-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordLitPun1A.dhall | FileCheck %s

-- CHECK: {{[{] x = 0 [}]}}
