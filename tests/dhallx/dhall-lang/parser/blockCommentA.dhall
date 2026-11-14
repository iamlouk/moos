-- RUN: %dhall --parse %lang/tests/parser/success/blockCommentA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{1}}
