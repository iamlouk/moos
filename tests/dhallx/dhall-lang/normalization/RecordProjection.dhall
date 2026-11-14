-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordProjectionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x = 1, z = 3 [}]}}
