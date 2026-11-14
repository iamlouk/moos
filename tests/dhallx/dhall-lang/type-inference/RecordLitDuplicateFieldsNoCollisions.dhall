-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordLitDuplicateFieldsNoCollisionsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : [{] y : Natural, z : Natural [}] [}]}}
