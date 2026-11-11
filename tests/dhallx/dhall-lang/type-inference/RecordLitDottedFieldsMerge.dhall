-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordLitDottedFieldsMergeA.dhall | FileCheck %s

-- CHECK: {{forall r : [{] z : Natural [}] -> [{] x : [{] y : Natural, z : Natural [}] [}]}}
