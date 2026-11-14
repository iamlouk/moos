-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordLitSortFieldsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a : Natural, b : Natural [}]}}
