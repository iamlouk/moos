-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordTypeLeadingCommaA.dhall | FileCheck %s

-- CHECK: {{[{] x : T, y : U [}]}}
