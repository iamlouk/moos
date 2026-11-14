-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordLitDottedFieldsMergeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(r : [{] z : Natural [}]\) -> [{] x : [{] y : Natural, z : Natural [}] [}]}}
