-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordSortFieldsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a = 0, b = 1 [}]}}
