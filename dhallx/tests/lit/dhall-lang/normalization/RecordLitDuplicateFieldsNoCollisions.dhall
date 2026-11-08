-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordLitDuplicateFieldsNoCollisionsA.dhall | FileCheck %s

-- CHECK: {{[{] x = [{] y = 0, z = 0 [}] [}]}}
