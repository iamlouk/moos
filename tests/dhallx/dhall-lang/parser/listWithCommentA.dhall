-- RUN: %dhall --parse %lang/tests/parser/success/listWithCommentA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[1, 2, 3\]}}
