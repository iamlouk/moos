-- RUN: %dhall --parse %lang/tests/parser/success/text/doubleQuotedStringA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"ABC"}}
