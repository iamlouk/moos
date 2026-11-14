-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordTypeSortFieldsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a : Natural, b : Bool [}]}}
