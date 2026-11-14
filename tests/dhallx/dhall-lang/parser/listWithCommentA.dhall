-- RUN: %dhall --parse %lang/tests/parser/success/listWithCommentA.dhall | FileCheck %s

-- CHECK: {{\[1, 2, 3\]}}
