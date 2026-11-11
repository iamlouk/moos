-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordTypeEmptyCommaA.dhall | FileCheck %s

-- CHECK: {{[{][}]}}
