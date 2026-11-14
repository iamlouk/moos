-- RUN: %dhall --parse %lang/tests/parser/success/text/singleLineA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"foo"}}
