-- RUN: %dhall --normalize < %s | FileCheck %s
-- text: imports compose with the Text builtins ("Hello, world!\n" = 14 chars)
-- CHECK: 14
Text/length (text:./data/example.txt)
