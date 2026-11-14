-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordTypeEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{][}]}}
