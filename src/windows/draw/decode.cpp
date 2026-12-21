// No shell codecs or filenames: the two built-in cover decoders see
// the selected bytes. The caller owns the fixed-size premultiplied output.
#include <windows.h>
#include <wincodec.h>
#include <wrl/client.h>
#pragma comment(lib, "windowscodecs.lib")
#pragma comment(lib, "ole32.lib") // PropVariantClear on EXIF orientation metadata

extern "C" bool agenthub_decode_cover(const BYTE *data, UINT bytes, UINT width, UINT height,
                                      BYTE *out, UINT capacity) {
    using Microsoft::WRL::ComPtr;
    if (!data || !out || bytes < 8 || bytes > 20 * 1024 * 1024 ||
        !width || !height || width > 1024 || height > 512 ||
        capacity != width * height * 4) return false;
    const bool jpeg = data[0] == 0xff && data[1] == 0xd8 && data[2] == 0xff;
    if (!jpeg && !(data[0] == 137 && data[1] == 'P' && data[2] == 'N' && data[3] == 'G'))
        return false;

    ComPtr<IWICImagingFactory> factory;
    ComPtr<IWICStream> stream;
    ComPtr<IWICBitmapDecoder> decoder;
    ComPtr<IWICBitmapFrameDecode> frame;
    UINT w = 0, h = 0;
    if (FAILED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER,
                                 IID_PPV_ARGS(factory.GetAddressOf()))) ||
        FAILED(factory->CreateStream(&stream)) ||
        FAILED(stream->InitializeFromMemory(const_cast<BYTE *>(data), bytes)) ||
        FAILED(CoCreateInstance(jpeg ? CLSID_WICJpegDecoder : CLSID_WICPngDecoder,
                                nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(decoder.GetAddressOf()))) ||
        FAILED(decoder->Initialize(stream.Get(), WICDecodeMetadataCacheOnDemand)) ||
        FAILED(decoder->GetFrame(0, &frame)) || FAILED(frame->GetSize(&w, &h)) ||
        !w || !h || w > 16384 || h > 16384 || w * h > 50000000) return false;

    IWICBitmapSource *source = frame.Get();
    ComPtr<IWICBitmapFlipRotator> rotated;
    ComPtr<IWICMetadataQueryReader> reader;
    if (jpeg && SUCCEEDED(frame->GetMetadataQueryReader(&reader))) {
        PROPVARIANT v = {};
        if (SUCCEEDED(reader->GetMetadataByName(L"/app1/ifd/{ushort=274}", &v))) {
            const unsigned orientation = v.vt == VT_UI2 ? v.uiVal : 1;
            PropVariantClear(&v);
            if (orientation >= 2 && orientation <= 8) {
                // WIC applies rotation first, followed by the requested flip.
                const unsigned mirror = WICBitmapTransformFlipHorizontal;
                const unsigned ops[] = {0, 0, mirror, 2, 2 | mirror, 1 | mirror, 1, 3 | mirror, 3};
                if (FAILED(factory->CreateBitmapFlipRotator(&rotated)) ||
                    FAILED(rotated->Initialize(source, static_cast<WICBitmapTransformOptions>(ops[orientation]))) ||
                    FAILED(rotated->GetSize(&w, &h))) return false;
                source = rotated.Get();
            }
        }
    }

    // Aspect fill before scaling. Never distort a tall photograph into a banner.
    ComPtr<IWICBitmapClipper> clipped;
    ComPtr<IWICBitmapScaler> scaled;
    if (w * height != h * width) {
        UINT cw = w, ch = h;
        if (w * height > h * width) cw = (h * width + height / 2) / height;
        else ch = (w * height + width / 2) / width;
        if (!cw || !ch) return false;
        WICRect crop = {int((w - cw) / 2), int((h - ch) / 2), int(cw), int(ch)};
        if (FAILED(factory->CreateBitmapClipper(&clipped)) ||
            FAILED(clipped->Initialize(source, &crop))) return false;
        source = clipped.Get();
        w = cw;
        h = ch;
    }
    if (w != width || h != height) {
        if (FAILED(factory->CreateBitmapScaler(&scaled)) ||
            FAILED(scaled->Initialize(source, width, height,
                w > width ? WICBitmapInterpolationModeFant : WICBitmapInterpolationModeLinear))) return false;
        source = scaled.Get();
    }
    ComPtr<IWICFormatConverter> converter;
    if (FAILED(factory->CreateFormatConverter(&converter)) ||
        FAILED(converter->Initialize(source, GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone, nullptr, 0.0, WICBitmapPaletteTypeCustom))) return false;
    return SUCCEEDED(converter->CopyPixels(nullptr, width * 4, capacity, out));
}

extern "C" bool agenthub_decode_sheet(const BYTE *data, UINT bytes, BYTE *out, UINT capacity) {
    using Microsoft::WRL::ComPtr;
    if (!out || !data || bytes<16 || bytes>16777216 || capacity!=768*864*4) return false;
    bool png = !memcmp(data,"\x89PNG\r\n\x1a\n",8);
    bool webp = !memcmp(data,"RIFF",4) && !memcmp(data+8,"WEBP",4);
    if (!png && !webp) return false;
    ComPtr<IWICImagingFactory> f;
    ComPtr<IWICStream> stream;
    ComPtr<IWICBitmapDecoder> decoder;
    ComPtr<IWICBitmapFrameDecode> frame;
    ComPtr<IWICBitmapScaler> scaled;
    ComPtr<IWICFormatConverter> converted;
    UINT w=0,h=0;
    if(FAILED(CoCreateInstance(CLSID_WICImagingFactory,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(f.GetAddressOf()))) ||
       FAILED(f->CreateStream(&stream)) ||
       FAILED(stream->InitializeFromMemory(const_cast<BYTE*>(data),bytes)) ||
       FAILED(f->CreateDecoderFromStream(stream.Get(),&GUID_VendorMicrosoft,WICDecodeMetadataCacheOnDemand,&decoder)) ||
       FAILED(decoder->GetFrame(0,&frame)) || FAILED(frame->GetSize(&w,&h)) ||
       w<128 || h<144 || w>3072 || h>3744 || w%8 || h%9 ||
       FAILED(f->CreateBitmapScaler(&scaled)) ||
       FAILED(scaled->Initialize(frame.Get(),768,864,WICBitmapInterpolationModeFant)) ||
       FAILED(f->CreateFormatConverter(&converted)) ||
       FAILED(converted->Initialize(scaled.Get(),GUID_WICPixelFormat32bppRGBA,WICBitmapDitherTypeNone,nullptr,0,WICBitmapPaletteTypeCustom))) return false;
    return SUCCEEDED(converted->CopyPixels(nullptr,768*4,capacity,out));
}
