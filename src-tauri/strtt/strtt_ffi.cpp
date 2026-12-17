// C-Schnittstelle zwischen dem strtt-Kern (StRtt + OpenOCD-ST-LINK-Treiber) und der Rust-GUI.
#include <vector>
#include <exception>
#include "strtt.h"
#include "log.h"
#include "adapter.h"

extern "C" {

typedef void (*strtt_data_cb)(void *ctx, int channel, const uint8_t *data, size_t len);

void strtt_set_log_hook(strtt_log_hook_t hook) { strtt_log_hook = hook; }
void strtt_set_debug_level(int level) { debug_level = level; }
void strtt_set_serial(const char *serial) { adapter_set_required_serial(serial); }

void *strtt_create(uint32_t ram_start, uint8_t ap)
{
    try { return new StRtt(ram_start, ap); } catch (...) { return nullptr; }
}

void strtt_destroy(void *h)
{
    try { delete static_cast<StRtt *>(h); } catch (...) {}
}

int strtt_open(void *h, int use_tcp, uint16_t tcp_port)
{
    try { return static_cast<StRtt *>(h)->open(use_tcp != 0, tcp_port); } catch (...) { return -1000; }
}

int strtt_find(void *h, uint32_t ram_kb)
{
    try {
        auto *r = static_cast<StRtt *>(h);
        int res = r->findRtt(ram_kb);
        if (res == ERROR_OK)
            r->getRttDesc();
        return res;
    } catch (...) { return -1000; }
}

int strtt_read(void *h, strtt_data_cb cb, void *ctx)
{
    try {
        auto *r = static_cast<StRtt *>(h);
        r->addChannelHandler([cb, ctx](const int index, const std::vector<uint8_t> *buf) {
            if (buf && !buf->empty())
                cb(ctx, index, buf->data(), buf->size());
        });
        return r->readRtt();
    } catch (...) { return -1000; }
}

// Liefert die Anzahl geschriebener Bytes (0 = Puffer im Target voll) oder < 0 bei Fehler.
int strtt_write(void *h, int channel, const uint8_t *data, size_t len)
{
    try {
        std::vector<uint8_t> buf(data, data + len);
        return static_cast<StRtt *>(h)->writeRtt(channel, &buf);
    } catch (...) { return -1000; }
}

} // extern "C"
