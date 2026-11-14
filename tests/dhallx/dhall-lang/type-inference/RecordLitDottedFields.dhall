-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordLitDottedFieldsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : [{] y : [{] z : Natural [}] [}] [}]}}
