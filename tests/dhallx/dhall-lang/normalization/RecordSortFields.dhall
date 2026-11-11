-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordSortFieldsA.dhall | FileCheck %s

-- CHECK: {{[{] a = 0, b = 1 [}]}}
