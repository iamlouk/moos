-- RUN: %dhall --parse %lang/tests/parser/success/text/preserveCommentA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"-- \$--\$--[{]--[}]\$"}}
