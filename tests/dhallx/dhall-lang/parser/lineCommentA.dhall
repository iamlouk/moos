-- RUN: %dhall --parse %lang/tests/parser/success/lineCommentA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{1}}
