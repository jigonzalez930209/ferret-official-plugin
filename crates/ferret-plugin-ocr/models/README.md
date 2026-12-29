# Models

From [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR), Copyright PaddlePaddle Authors,
under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0). Not changed.

| File | Source | SHA-256 |
|---|---|---|
| `det.onnx` | [PP-OCRv5_mobile_det_onnx](https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx) | `a431985659dc921974177a95adcfbb90fd9e51989a5e04d70d0b75f597b6e61d` |
| `rec.onnx` | [latin_PP-OCRv5_mobile_rec_onnx](https://huggingface.co/PaddlePaddle/latin_PP-OCRv5_mobile_rec_onnx) | `7888113072263cb471b93f66dd5e2ad70548dc526fa1ace760d0d973dd121498` |

`chars.txt` is the list of characters in the `inference.yml` of the second one.

The other alphabets are not here: the plugin downloads them, from the same place and with the
same license. `chinese.txt`, `korean.txt`, `cyrillic.txt` and `arabic.txt` are the lists of
characters in their `inference.yml`.
