-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordTypeSortFieldsA.dhall | FileCheck %s

-- CHECK: {{[{] a : Natural, b : Bool [}]}}
