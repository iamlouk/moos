-- RUN: %dhall --parse %lang/tests/parser/success/unit/EmptyRecordLiteralA.dhall | FileCheck %s

-- CHECK: {{[{]=[}]}}
