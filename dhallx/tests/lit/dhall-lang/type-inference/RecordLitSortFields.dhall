-- XFAIL: *
-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordLitSortFieldsA.dhall | FileCheck %s

-- CHECK: {{[{] b : Natural, a : Natural [}]}}
