-- RUN: %dhall --parse %lang/tests/parser/success/text/preserveCommentA.dhall | FileCheck %s

-- CHECK: {{"-- \$--\$--[{]--[}]\$"}}
