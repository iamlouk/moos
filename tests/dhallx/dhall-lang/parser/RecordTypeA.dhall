-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordTypeA.dhall | FileCheck %s

-- CHECK: {{[{] x : T, y : U [}]}}
