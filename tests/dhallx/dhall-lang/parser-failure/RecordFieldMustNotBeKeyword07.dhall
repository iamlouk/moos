-- RUN: not %dhall --parse %lang/tests/parser/failure/unit/RecordFieldMustNotBeKeyword07.dhall 2>&1 | FileCheck %s

-- CHECK: {{error}}
