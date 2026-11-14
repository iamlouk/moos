-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordTypeTrailingCommaA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : T, y : U [}]}}
