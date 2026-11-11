-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListLitTrailingAndLeadingCommasA.dhall | FileCheck %s

-- CHECK: {{\[x, y\]}}
