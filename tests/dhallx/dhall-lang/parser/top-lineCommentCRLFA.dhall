-- RUN: %dhall --parse %lang/tests/parser/success/lineCommentCRLFA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{1}}
