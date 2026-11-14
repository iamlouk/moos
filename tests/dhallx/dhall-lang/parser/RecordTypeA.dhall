-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : T, y : U [}]}}
