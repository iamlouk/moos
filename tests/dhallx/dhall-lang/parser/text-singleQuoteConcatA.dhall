-- RUN: %dhall --parse %lang/tests/parser/success/text/singleQuoteConcatA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"a" \+\+ "b"}}
