-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordTypeLeadingCommaA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : T, y : U [}]}}
