-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordTypeTrailingAndLeadingCommasA.dhall | FileCheck %s

-- CHECK: {{[{] x : T, y : U [}]}}
