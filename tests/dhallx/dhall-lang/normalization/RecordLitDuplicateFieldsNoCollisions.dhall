-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordLitDuplicateFieldsNoCollisionsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x = [{] y = 0, z = 0 [}] [}]}}
