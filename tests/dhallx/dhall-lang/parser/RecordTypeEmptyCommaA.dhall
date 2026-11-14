-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordTypeEmptyCommaA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{][}]}}
