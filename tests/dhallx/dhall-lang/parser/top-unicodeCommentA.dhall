-- RUN: %dhall --parse %lang/tests/parser/success/unicodeCommentA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{1}}
