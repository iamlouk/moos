-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordTypeEmptyA.dhall | FileCheck %s

-- CHECK: {{[{][}]}}
