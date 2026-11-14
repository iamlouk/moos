-- RUN: %dhall --parse %lang/tests/parser/success/text/singleQuoteConcatA.dhall | FileCheck %s

-- CHECK: {{"a" \+\+ "b"}}
