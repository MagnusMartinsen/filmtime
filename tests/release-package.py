import importlib.util,pathlib,tempfile,unittest,tarfile,json,hashlib
spec=importlib.util.spec_from_file_location('release',pathlib.Path(__file__).resolve().parents[1]/'scripts/release-files.py');release=importlib.util.module_from_spec(spec);spec.loader.exec_module(release)
class PackageTests(unittest.TestCase):
 def test_no_runtime_data_and_manifest_verified(self):
  with tempfile.TemporaryDirectory() as d:
   root=pathlib.Path(d);(root/'src').mkdir();(root/'src/main.rs').write_text('fn main() {}');(root/'data').mkdir();(root/'data/sessions.json').write_text('private');(root/'.env').write_text('private')
   old=release.ROOT;release.ROOT=root
   try:
    files=release.source_files(root);self.assertEqual([x.relative_to(root).as_posix() for x in files],['src/main.rs']);target=root/'dist/source.tar';release.package(files,target)
    with tarfile.open(target) as t:
     self.assertEqual(len(t.getnames()),2);m=json.load(t.extractfile('filmtime/SOURCE-MANIFEST.json'));self.assertEqual(m['src/main.rs'],hashlib.sha256(b'fn main() {}').hexdigest())
    with self.assertRaises(ValueError):release.package(files,target)
   finally:release.ROOT=old
 def test_symlinks_and_private_extensions_rejected(self):
  with tempfile.TemporaryDirectory() as d:
   root=pathlib.Path(d);(root/'static').mkdir();link=root/'static/link';link.symlink_to('/etc/hostname')
   with self.assertRaises(ValueError):release.source_files(root)
   link.unlink();(root/'static/private.sqlite').write_text('private')
   with self.assertRaises(ValueError):release.source_files(root)
if __name__=='__main__':unittest.main()
