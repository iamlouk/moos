-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordLitDuplicateFieldsNoCollisionsA.dhall | FileCheck %s

-- CHECK: {{[{] x : [{] y : Natural, z : Natural [}] [}]}}
