-- RUN: not %dhall --parse %lang/tests/parser/failure/unit/RecordFieldMustNotBeKeyword05.dhall 2>&1 | FileCheck %s

-- CHECK: {{error}}
