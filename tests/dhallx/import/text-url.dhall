-- RUN: %dhall --normalize < %s | FileCheck %s
-- `text:./path` reads the file as raw Text (relative to the importing file)
-- CHECK: "Hello, world!
text:./data/example.txt
