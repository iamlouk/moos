-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordLitDottedFieldsA.dhall | FileCheck %s

-- CHECK: {{[{] x : [{] y : [{] z : Natural [}] [}] [}]}}
