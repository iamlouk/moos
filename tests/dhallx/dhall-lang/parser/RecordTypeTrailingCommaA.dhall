-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordTypeTrailingCommaA.dhall | FileCheck %s

-- CHECK: {{[{] x : T, y : U [}]}}
