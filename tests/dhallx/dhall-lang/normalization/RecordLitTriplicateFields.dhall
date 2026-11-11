-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordLitTriplicateFieldsA.dhall | FileCheck %s

-- CHECK: {{\\a : [{] x : Natural [}] -> \\b : [{] y : Natural [}] -> \\c : [{] z : Natural [}] -> [{] k = a ∧ b ∧ c [}]}}
