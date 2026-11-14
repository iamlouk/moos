-- RUN: %dhall --parse %lang/tests/parser/success/text/doubleQuotedStringA.dhall | FileCheck %s

-- CHECK: {{"ABC"}}
